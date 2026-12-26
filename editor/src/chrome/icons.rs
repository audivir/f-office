//! The chrome's icons, drawn as vector paths on a 24-unit grid. No icon file or font is part of the
//! editor: each icon is a short list of path segments that GPUI fills or strokes.
//!
//! The parts of the component library, such as a menu item's check mark or a check box, ask the
//! app for icon files by name. [`IconAssets`] answers those names with an SVG text that it writes
//! from the same path lists, so the app that hosts the chrome gives it as its asset source.

use std::borrow::Cow;
use std::fmt::Write as _;

use gpui::{
    App, AssetSource, Bounds, Hsla, IntoElement, LineCap, LineJoin, PathBuilder, PathStyle, Pixels,
    Point, SharedString, StrokeOptions, Styled, Window, canvas, point, px,
};

/// An icon of the chrome.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    /// Undo.
    Undo,
    /// Redo.
    Redo,
    /// Print.
    Print,
    /// Save: a floppy disk.
    Save,
    /// Paint format: a paint roller.
    PaintFormat,
    /// Highlight color: a marker pen.
    Highlight,
    /// Insert link.
    Link,
    /// Insert image.
    Image,
    /// Align left.
    AlignLeft,
    /// Align center.
    AlignCenter,
    /// Align right.
    AlignRight,
    /// Justify.
    AlignJustify,
    /// Line & paragraph spacing.
    LineSpacing,
    /// Numbered list.
    NumberedList,
    /// Bulleted list.
    BulletedList,
    /// Decrease indent.
    IndentDecrease,
    /// Increase indent.
    IndentIncrease,
    /// Clear formatting.
    ClearFormatting,
    /// The borders of table cells: a square with the lines between its four cells.
    Borders,
    /// A chevron that points down: a list opens.
    ChevronDown,
    /// A chevron that points up: Hide the menus.
    ChevronUp,
    /// Three dots in a column: the toolbar's overflow.
    MoreVertical,
    /// Minus: decrease the font size.
    Minus,
    /// Plus: increase the font size.
    Plus,
    /// A folder: the Files button of the header.
    Folder,
    /// An open folder: Open file button in the unified desktop title bar.
    FolderOpen,
    /// A page with a folded corner: a file on this computer.
    File,
    /// A cloud with a check mark: saved.
    CloudSaved,
    /// Two arrows that go round in a circle: saving.
    CloudSaving,
    /// A cloud with an upward arrow: save to Drive.
    CloudUpload,
    /// A cloud with a cross: not saved.
    CloudError,
    /// A sun: the light theme, as the theme button of f-office.org draws it.
    Sun,
    /// A crescent moon: the dark theme, as the theme button of f-office.org draws it.
    Moon,
    /// A screen: the theme that follows the system.
    Monitor,
    /// A cross: close.
    Close,
    /// A magnifying glass: search.
    Search,
    /// A box with an arrow out of it: open a link.
    OpenLink,
    /// Two sheets: copy.
    Copy,
    /// A pencil: edit.
    Edit,
    /// A link cut in two: remove a link.
    Unlink,
    /// A check mark: a checked menu item or check box.
    Check,
    /// A chevron that points right: a submenu.
    ChevronRight,
    /// A chevron that points left: a submenu that opens to the left.
    ChevronLeft,
    /// Window maximize: a single square frame.
    WindowMaximize,
    /// Window restore: two overlapping square frames.
    WindowRestore,
    /// A person, a head over shoulders: the Sign in button of the header, as f-office.org's
    /// header draws it.
    Person,
    /// A speech bubble with a pencil: Suggesting.
    Suggest,
    /// An eye: Viewing.
    Eye,
}

/// One segment of a path on the 24-unit grid.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Seg {
    /// Start a new figure at a point.
    M(f32, f32),
    /// A line to a point.
    L(f32, f32),
    /// A cubic curve with two control points to a point.
    C(f32, f32, f32, f32, f32, f32),
    /// An elliptic arc with one radius, the large-arc and sweep flags, to a point.
    A(f32, bool, bool, f32, f32),
    /// Close the figure.
    Z,
}

/// A figure: stroked with a width in grid units, or filled.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shape {
    fill: bool,
    width: f32,
    /// Whether the stroke has round ends and corners, as the icons of f-office.org's pages
    /// have; the others have butt ends and mitered corners.
    round: bool,
    segs: &'static [Seg],
}

/// A figure stroked 2 units wide, the width of every line of the icons.
const fn stroke(segs: &'static [Seg]) -> Shape {
    Shape {
        fill: false,
        width: 2.0,
        round: false,
        segs,
    }
}

/// A figure stroked 2 units wide with round ends and corners, as the icons of f-office.org's
/// header draw it.
const fn round(segs: &'static [Seg]) -> Shape {
    Shape {
        fill: false,
        width: 2.0,
        round: true,
        segs,
    }
}

/// A figure stroked 1.25 units wide, for small marks such as the digits of a list.
const fn thin(segs: &'static [Seg]) -> Shape {
    Shape {
        fill: false,
        width: 1.25,
        round: false,
        segs,
    }
}

const fn fill(segs: &'static [Seg]) -> Shape {
    Shape {
        fill: true,
        width: 0.0,
        round: false,
        segs,
    }
}

use Seg::{A, C, L, M, Z};

/// A filled dot of radius 1.6 units at a point, as four cubic curves (0.8836 is 1.6 times the
/// constant 0.5523 that brings a cubic curve within 0.03% of a quarter circle).
macro_rules! dot {
    ($x:expr, $y:expr) => {
        fill(&[
            M($x + 1.6, $y),
            C($x + 1.6, $y + 0.8836, $x + 0.8836, $y + 1.6, $x, $y + 1.6),
            C($x - 0.8836, $y + 1.6, $x - 1.6, $y + 0.8836, $x - 1.6, $y),
            C($x - 1.6, $y - 0.8836, $x - 0.8836, $y - 1.6, $x, $y - 1.6),
            C($x + 0.8836, $y - 1.6, $x + 1.6, $y - 0.8836, $x + 1.6, $y),
            Z,
        ])
    };
}

const UNDO: &[Shape] = &[stroke(&[
    M(8.0, 5.0),
    L(4.0, 9.0),
    L(8.0, 13.0),
    M(4.0, 9.0),
    L(14.5, 9.0),
    C(17.5, 9.0, 20.0, 11.5, 20.0, 14.5),
    C(20.0, 17.5, 17.5, 20.0, 14.5, 20.0),
    L(9.0, 20.0),
])];

const REDO: &[Shape] = &[stroke(&[
    M(16.0, 5.0),
    L(20.0, 9.0),
    L(16.0, 13.0),
    M(20.0, 9.0),
    L(9.5, 9.0),
    C(6.5, 9.0, 4.0, 11.5, 4.0, 14.5),
    C(4.0, 17.5, 6.5, 20.0, 9.5, 20.0),
    L(15.0, 20.0),
])];

const PRINT: &[Shape] = &[stroke(&[
    M(7.0, 9.0),
    L(7.0, 4.0),
    L(17.0, 4.0),
    L(17.0, 9.0),
    M(7.0, 17.0),
    L(4.0, 17.0),
    L(4.0, 9.0),
    L(20.0, 9.0),
    L(20.0, 17.0),
    L(17.0, 17.0),
    M(7.0, 14.0),
    L(17.0, 14.0),
    L(17.0, 20.0),
    L(7.0, 20.0),
    Z,
])];

const SAVE: &[Shape] = &[round(&[
    M(4.0, 5.0),
    A(1.0, false, true, 5.0, 4.0),
    L(16.0, 4.0),
    L(20.0, 8.0),
    L(20.0, 19.0),
    A(1.0, false, true, 19.0, 20.0),
    L(5.0, 20.0),
    A(1.0, false, true, 4.0, 19.0),
    Z,
    M(8.0, 4.0),
    L(8.0, 9.0),
    L(15.0, 9.0),
    L(15.0, 4.0),
    M(7.0, 20.0),
    L(7.0, 13.5),
    L(17.0, 13.5),
    L(17.0, 20.0),
])];

const WINDOW_MAXIMIZE: &[Shape] = &[stroke(&[
    M(5.5, 5.5),
    L(18.5, 5.5),
    L(18.5, 18.5),
    L(5.5, 18.5),
    Z,
])];

const WINDOW_RESTORE: &[Shape] = &[stroke(&[
    M(5.0, 8.5),
    L(15.5, 8.5),
    L(15.5, 19.0),
    L(5.0, 19.0),
    Z,
    M(8.5, 8.5),
    L(8.5, 5.0),
    L(19.0, 5.0),
    L(19.0, 15.5),
    L(15.5, 15.5),
])];

const PERSON: &[Shape] = &[round(&[
    M(12.0, 12.0),
    A(4.0, true, false, 12.0, 4.0),
    A(4.0, false, false, 12.0, 12.0),
    Z,
    M(5.0, 20.0),
    A(7.0, false, true, 19.0, 20.0),
])];

const PAINT_FORMAT: &[Shape] = &[stroke(&[
    M(4.0, 4.0),
    L(17.0, 4.0),
    L(17.0, 10.0),
    L(4.0, 10.0),
    Z,
    M(17.0, 7.0),
    L(20.0, 7.0),
    L(20.0, 13.0),
    L(11.0, 13.0),
    L(11.0, 16.0),
    M(9.0, 16.0),
    L(13.0, 16.0),
    L(13.0, 21.0),
    L(9.0, 21.0),
    Z,
])];

const HIGHLIGHT: &[Shape] = &[stroke(&[
    M(15.0, 4.0),
    L(20.0, 9.0),
    L(11.0, 18.0),
    L(6.0, 18.0),
    L(6.0, 13.0),
    Z,
    M(12.0, 7.0),
    L(17.0, 12.0),
])];

const LINK: &[Shape] = &[stroke(&[
    M(10.0, 8.0),
    L(7.0, 8.0),
    A(4.0, false, false, 7.0, 16.0),
    L(10.0, 16.0),
    M(14.0, 8.0),
    L(17.0, 8.0),
    A(4.0, false, true, 17.0, 16.0),
    L(14.0, 16.0),
    M(8.0, 12.0),
    L(16.0, 12.0),
])];

const ALIGN_LEFT: &[Shape] = &[stroke(&[
    M(4.0, 6.0),
    L(20.0, 6.0),
    M(4.0, 10.0),
    L(14.0, 10.0),
    M(4.0, 14.0),
    L(20.0, 14.0),
    M(4.0, 18.0),
    L(14.0, 18.0),
])];

const ALIGN_CENTER: &[Shape] = &[stroke(&[
    M(4.0, 6.0),
    L(20.0, 6.0),
    M(7.0, 10.0),
    L(17.0, 10.0),
    M(4.0, 14.0),
    L(20.0, 14.0),
    M(7.0, 18.0),
    L(17.0, 18.0),
])];

const ALIGN_RIGHT: &[Shape] = &[stroke(&[
    M(4.0, 6.0),
    L(20.0, 6.0),
    M(10.0, 10.0),
    L(20.0, 10.0),
    M(4.0, 14.0),
    L(20.0, 14.0),
    M(10.0, 18.0),
    L(20.0, 18.0),
])];

const ALIGN_JUSTIFY: &[Shape] = &[stroke(&[
    M(4.0, 6.0),
    L(20.0, 6.0),
    M(4.0, 10.0),
    L(20.0, 10.0),
    M(4.0, 14.0),
    L(20.0, 14.0),
    M(4.0, 18.0),
    L(20.0, 18.0),
])];

const LINE_SPACING: &[Shape] = &[stroke(&[
    M(11.0, 6.0),
    L(20.0, 6.0),
    M(11.0, 12.0),
    L(20.0, 12.0),
    M(11.0, 18.0),
    L(20.0, 18.0),
    M(6.0, 5.0),
    L(6.0, 19.0),
    M(3.5, 7.5),
    L(6.0, 5.0),
    L(8.5, 7.5),
    M(3.5, 16.5),
    L(6.0, 19.0),
    L(8.5, 16.5),
])];

const NUMBERED_LIST: &[Shape] = &[
    stroke(&[
        M(10.0, 6.0),
        L(20.0, 6.0),
        M(10.0, 12.0),
        L(20.0, 12.0),
        M(10.0, 18.0),
        L(20.0, 18.0),
    ]),
    // The digits 1, 2 and 3, each 4 units high and centred on its line.
    thin(&[M(3.75, 5.0), L(5.25, 4.0), L(5.25, 8.0)]),
    thin(&[
        M(3.5, 10.0),
        L(6.5, 10.0),
        L(6.5, 12.0),
        L(3.5, 12.0),
        L(3.5, 14.0),
        L(6.5, 14.0),
    ]),
    thin(&[
        M(3.5, 16.0),
        L(6.5, 16.0),
        L(6.5, 20.0),
        L(3.5, 20.0),
        M(4.0, 18.0),
        L(6.5, 18.0),
    ]),
];

const BULLETED_LIST: &[Shape] = &[
    stroke(&[
        M(10.0, 6.0),
        L(20.0, 6.0),
        M(10.0, 12.0),
        L(20.0, 12.0),
        M(10.0, 18.0),
        L(20.0, 18.0),
    ]),
    dot!(5.0, 6.0),
    dot!(5.0, 12.0),
    dot!(5.0, 18.0),
];

const INDENT_LINES: Shape = stroke(&[
    M(4.0, 4.0),
    L(20.0, 4.0),
    M(11.0, 9.5),
    L(20.0, 9.5),
    M(11.0, 14.5),
    L(20.0, 14.5),
    M(4.0, 20.0),
    L(20.0, 20.0),
]);

const INDENT_DECREASE: &[Shape] = &[
    INDENT_LINES,
    fill(&[M(8.0, 8.5), L(4.0, 12.0), L(8.0, 15.5), Z]),
];

const INDENT_INCREASE: &[Shape] = &[
    INDENT_LINES,
    fill(&[M(4.0, 8.5), L(8.0, 12.0), L(4.0, 15.5), Z]),
];

const CLEAR_FORMATTING: &[Shape] = &[stroke(&[
    M(7.0, 5.0),
    L(18.0, 5.0),
    M(12.5, 5.0),
    L(10.0, 19.0),
    M(4.0, 4.0),
    L(20.0, 20.0),
])];

const BORDERS: &[Shape] = &[stroke(&[
    M(4.0, 4.0),
    L(20.0, 4.0),
    L(20.0, 20.0),
    L(4.0, 20.0),
    Z,
    M(12.0, 4.0),
    L(12.0, 20.0),
    M(4.0, 12.0),
    L(20.0, 12.0),
])];

const CHEVRON_DOWN: &[Shape] = &[stroke(&[M(7.0, 10.0), L(12.0, 15.0), L(17.0, 10.0)])];

const CHEVRON_UP: &[Shape] = &[stroke(&[M(7.0, 14.0), L(12.0, 9.0), L(17.0, 14.0)])];

const CHEVRON_RIGHT: &[Shape] = &[stroke(&[M(10.0, 7.0), L(15.0, 12.0), L(10.0, 17.0)])];

const CHEVRON_LEFT: &[Shape] = &[stroke(&[M(14.0, 7.0), L(9.0, 12.0), L(14.0, 17.0)])];

const CHECK: &[Shape] = &[stroke(&[M(5.0, 12.5), L(9.5, 17.0), L(19.0, 7.5)])];

const MORE_VERTICAL: &[Shape] = &[dot!(12.0, 6.0), dot!(12.0, 12.0), dot!(12.0, 18.0)];

const MINUS: &[Shape] = &[stroke(&[M(6.0, 12.0), L(18.0, 12.0)])];

const PLUS: &[Shape] = &[stroke(&[
    M(6.0, 12.0),
    L(18.0, 12.0),
    M(12.0, 6.0),
    L(12.0, 18.0),
])];

// The folder, the page, the cloud and the arrows of f-office.org's header: the paths of its
// cloud bar, with their relative path commands written out as absolute points.
const FOLDER: &[Shape] = &[round(&[
    M(2.5, 6.5),
    A(2.0, false, true, 4.5, 4.5),
    L(9.0, 4.5),
    L(11.0, 7.0),
    L(19.0, 7.0),
    A(2.0, false, true, 21.0, 9.0),
    L(21.0, 17.5),
    A(2.0, false, true, 19.0, 19.5),
    L(4.0, 19.5),
    A(2.0, false, true, 2.0, 17.5),
    Z,
])];

const FOLDER_OPEN: &[Shape] = &[round(&[
    M(3.0, 19.0),
    L(3.0, 6.0),
    A(1.5, false, true, 4.5, 4.5),
    L(9.0, 4.5),
    L(11.0, 7.0),
    L(18.0, 7.0),
    A(1.5, false, true, 19.5, 8.5),
    L(19.5, 11.0),
    M(3.0, 19.0),
    L(5.6, 12.0),
    A(1.5, false, true, 7.0, 11.0),
    L(20.5, 11.0),
    A(1.2, false, true, 21.6, 12.6),
    L(19.2, 18.6),
    A(1.5, false, true, 17.8, 19.5),
    L(4.0, 19.5),
    L(3.0, 19.0),
])];

const FILE: &[Shape] = &[round(&[
    M(6.5, 3.0),
    L(14.5, 3.0),
    L(19.0, 7.5),
    L(19.0, 20.0),
    A(1.0, false, true, 18.0, 21.0),
    L(6.5, 21.0),
    A(1.0, false, true, 5.5, 20.0),
    L(5.5, 4.0),
    A(1.0, false, true, 6.5, 3.0),
    Z,
    M(14.5, 3.0),
    L(14.5, 7.5),
    L(19.0, 7.5),
])];

const CLOUD: Shape = round(&[
    M(6.5, 18.5),
    L(17.5, 18.5),
    A(4.5, false, false, 17.5, 9.5),
    A(6.2, false, false, 5.4, 10.65),
    A(4.0, false, false, 6.5, 18.5),
    Z,
]);

const CLOUD_SAVED: &[Shape] = &[
    CLOUD,
    round(&[M(8.75, 13.25), L(11.0, 15.5), L(15.25, 11.25)]),
];

const CLOUD_SAVING: &[Shape] = &[round(&[
    M(20.5, 12.0),
    A(8.5, false, false, 6.0, 6.0),
    L(3.5, 8.5),
    M(3.5, 3.5),
    L(3.5, 8.5),
    L(8.5, 8.5),
    M(3.5, 12.0),
    A(8.5, false, false, 18.0, 18.0),
    L(20.5, 15.5),
    M(20.5, 20.5),
    L(20.5, 15.5),
    L(15.5, 15.5),
])];

const CLOUD_UPLOAD: &[Shape] = &[
    CLOUD,
    round(&[
        M(12.0, 16.0),
        L(12.0, 10.75),
        M(9.5, 13.0),
        L(12.0, 10.5),
        L(14.5, 13.0),
    ]),
];

const CLOUD_ERROR: &[Shape] = &[
    CLOUD,
    round(&[M(10.0, 11.5), L(14.0, 15.5), M(14.0, 11.5), L(10.0, 15.5)]),
];

// The sun, the moon and the screen of f-office.org's theme button: the icons of its icon set
// (Lucide 1.73), with their relative path commands written out as absolute points.
const SUN: &[Shape] = &[
    round(&[
        M(8.0, 12.0),
        A(4.0, true, true, 16.0, 12.0),
        A(4.0, true, true, 8.0, 12.0),
        Z,
    ]),
    round(&[
        M(12.0, 2.0),
        L(12.0, 4.0),
        M(12.0, 20.0),
        L(12.0, 22.0),
        M(4.93, 4.93),
        L(6.34, 6.34),
        M(17.66, 17.66),
        L(19.07, 19.07),
        M(2.0, 12.0),
        L(4.0, 12.0),
        M(20.0, 12.0),
        L(22.0, 12.0),
        M(6.34, 17.66),
        L(4.93, 19.07),
        M(19.07, 4.93),
        L(17.66, 6.34),
    ]),
];

const MOON: &[Shape] = &[round(&[
    M(20.985, 12.486),
    A(9.0, true, true, 11.512, 3.014),
    C(11.917, 2.992, 12.129, 3.474, 11.914, 3.817),
    A(6.0, false, false, 20.182, 12.085),
    C(20.526, 11.87, 21.007, 12.081, 20.985, 12.486),
])];

const MONITOR: &[Shape] = &[round(&[
    M(4.0, 3.0),
    L(20.0, 3.0),
    A(2.0, false, true, 22.0, 5.0),
    L(22.0, 15.0),
    A(2.0, false, true, 20.0, 17.0),
    L(4.0, 17.0),
    A(2.0, false, true, 2.0, 15.0),
    L(2.0, 5.0),
    A(2.0, false, true, 4.0, 3.0),
    Z,
    M(8.0, 21.0),
    L(16.0, 21.0),
    M(12.0, 17.0),
    L(12.0, 21.0),
])];

const CLOSE: &[Shape] = &[stroke(&[
    M(6.0, 6.0),
    L(18.0, 18.0),
    M(18.0, 6.0),
    L(6.0, 18.0),
])];

const SEARCH: &[Shape] = &[stroke(&[
    M(4.0, 10.5),
    A(6.5, true, true, 17.0, 10.5),
    A(6.5, true, true, 4.0, 10.5),
    Z,
    M(15.0, 15.0),
    L(20.0, 20.0),
])];

const OPEN_LINK: &[Shape] = &[stroke(&[
    M(11.0, 5.0),
    L(5.0, 5.0),
    L(5.0, 19.0),
    L(19.0, 19.0),
    L(19.0, 13.0),
    M(14.0, 4.0),
    L(20.0, 4.0),
    L(20.0, 10.0),
    M(20.0, 4.0),
    L(11.0, 13.0),
])];

const COPY: &[Shape] = &[stroke(&[
    M(9.0, 9.0),
    L(20.0, 9.0),
    L(20.0, 20.0),
    L(9.0, 20.0),
    Z,
    M(15.0, 9.0),
    L(15.0, 4.0),
    L(4.0, 4.0),
    L(4.0, 15.0),
    L(9.0, 15.0),
])];

const EDIT: &[Shape] = &[stroke(&[
    M(4.0, 20.0),
    L(8.0, 19.0),
    L(19.0, 8.0),
    L(16.0, 5.0),
    L(5.0, 16.0),
    Z,
    M(14.0, 7.0),
    L(17.0, 10.0),
])];

const SUGGEST: &[Shape] = &[
    round(&[
        M(4.0, 4.0),
        L(20.0, 4.0),
        L(20.0, 16.0),
        L(8.0, 16.0),
        L(4.0, 20.0),
        Z,
    ]),
    round(&[
        M(8.5, 12.5),
        L(9.0, 10.5),
        L(13.5, 6.0),
        L(15.0, 7.5),
        L(10.5, 12.0),
        Z,
    ]),
];

const EYE: &[Shape] = &[round(&[
    M(2.0, 12.0),
    C(4.5, 7.0, 8.0, 5.0, 12.0, 5.0),
    C(16.0, 5.0, 19.5, 7.0, 22.0, 12.0),
    C(19.5, 17.0, 16.0, 19.0, 12.0, 19.0),
    C(8.0, 19.0, 4.5, 17.0, 2.0, 12.0),
    Z,
    M(9.0, 12.0),
    A(3.0, true, true, 15.0, 12.0),
    A(3.0, true, true, 9.0, 12.0),
    Z,
])];

const UNLINK: &[Shape] = &[stroke(&[
    M(10.0, 8.0),
    L(7.0, 8.0),
    A(4.0, false, false, 7.0, 16.0),
    L(10.0, 16.0),
    M(14.0, 8.0),
    L(17.0, 8.0),
    A(4.0, false, true, 17.0, 16.0),
    L(14.0, 16.0),
    M(12.0, 3.0),
    L(12.0, 6.0),
    M(12.0, 18.0),
    L(12.0, 21.0),
])];

const IMAGE: &[Shape] = &[
    stroke(&[
        M(4.0, 5.0),
        L(20.0, 5.0),
        L(20.0, 19.0),
        L(4.0, 19.0),
        Z,
        M(4.0, 16.0),
        L(9.5, 11.0),
        L(14.0, 15.0),
        L(16.5, 12.5),
        L(20.0, 16.0),
    ]),
    dot!(8.5, 9.0),
];

impl Icon {
    /// Every icon.
    pub const ALL: [Icon; 48] = [
        Icon::Undo,
        Icon::Redo,
        Icon::Print,
        Icon::Save,
        Icon::PaintFormat,
        Icon::Highlight,
        Icon::Link,
        Icon::Image,
        Icon::AlignLeft,
        Icon::AlignCenter,
        Icon::AlignRight,
        Icon::AlignJustify,
        Icon::LineSpacing,
        Icon::NumberedList,
        Icon::BulletedList,
        Icon::IndentDecrease,
        Icon::IndentIncrease,
        Icon::ClearFormatting,
        Icon::Borders,
        Icon::ChevronDown,
        Icon::ChevronUp,
        Icon::MoreVertical,
        Icon::Minus,
        Icon::Plus,
        Icon::Folder,
        Icon::FolderOpen,
        Icon::File,
        Icon::CloudSaved,
        Icon::CloudSaving,
        Icon::CloudUpload,
        Icon::CloudError,
        Icon::Sun,
        Icon::Moon,
        Icon::Monitor,
        Icon::Close,
        Icon::Search,
        Icon::OpenLink,
        Icon::Copy,
        Icon::Edit,
        Icon::Unlink,
        Icon::Check,
        Icon::ChevronRight,
        Icon::ChevronLeft,
        Icon::WindowMaximize,
        Icon::WindowRestore,
        Icon::Person,
        Icon::Suggest,
        Icon::Eye,
    ];

    fn shapes(self) -> &'static [Shape] {
        match self {
            Icon::Undo => UNDO,
            Icon::Redo => REDO,
            Icon::Print => PRINT,
            Icon::Save => SAVE,
            Icon::PaintFormat => PAINT_FORMAT,
            Icon::Highlight => HIGHLIGHT,
            Icon::Link => LINK,
            Icon::Image => IMAGE,
            Icon::AlignLeft => ALIGN_LEFT,
            Icon::AlignCenter => ALIGN_CENTER,
            Icon::AlignRight => ALIGN_RIGHT,
            Icon::AlignJustify => ALIGN_JUSTIFY,
            Icon::LineSpacing => LINE_SPACING,
            Icon::NumberedList => NUMBERED_LIST,
            Icon::BulletedList => BULLETED_LIST,
            Icon::IndentDecrease => INDENT_DECREASE,
            Icon::IndentIncrease => INDENT_INCREASE,
            Icon::ClearFormatting => CLEAR_FORMATTING,
            Icon::Borders => BORDERS,
            Icon::ChevronDown => CHEVRON_DOWN,
            Icon::ChevronUp => CHEVRON_UP,
            Icon::MoreVertical => MORE_VERTICAL,
            Icon::Minus => MINUS,
            Icon::Plus => PLUS,
            Icon::Folder => FOLDER,
            Icon::FolderOpen => FOLDER_OPEN,
            Icon::File => FILE,
            Icon::CloudSaved => CLOUD_SAVED,
            Icon::CloudSaving => CLOUD_SAVING,
            Icon::CloudUpload => CLOUD_UPLOAD,
            Icon::CloudError => CLOUD_ERROR,
            Icon::Sun => SUN,
            Icon::Moon => MOON,
            Icon::Monitor => MONITOR,
            Icon::Close => CLOSE,
            Icon::Search => SEARCH,
            Icon::OpenLink => OPEN_LINK,
            Icon::Copy => COPY,
            Icon::Edit => EDIT,
            Icon::Unlink => UNLINK,
            Icon::Check => CHECK,
            Icon::ChevronRight => CHEVRON_RIGHT,
            Icon::ChevronLeft => CHEVRON_LEFT,
            Icon::WindowMaximize => WINDOW_MAXIMIZE,
            Icon::WindowRestore => WINDOW_RESTORE,
            Icon::Person => PERSON,
            Icon::Suggest => SUGGEST,
            Icon::Eye => EYE,
        }
    }

    /// The icon as an SVG text on the 24-unit grid, in black: GPUI draws an SVG as a mask in the
    /// color of its element. A stroke has the ends and corners that `paint` draws.
    pub fn svg(self) -> String {
        let mut svg =
            String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">"#);
        for shape in self.shapes() {
            let mut data = String::new();
            for seg in shape.segs {
                // Writing to a String cannot fail.
                let _ = match *seg {
                    M(x, y) => write!(data, "M{x} {y}"),
                    L(x, y) => write!(data, "L{x} {y}"),
                    C(ax, ay, bx, by, x, y) => write!(data, "C{ax} {ay} {bx} {by} {x} {y}"),
                    A(radius, large, sweep, x, y) => write!(
                        data,
                        "A{radius} {radius} 0 {} {} {x} {y}",
                        u8::from(large),
                        u8::from(sweep)
                    ),
                    Z => write!(data, "Z"),
                };
            }
            let ends = if shape.round {
                r#" stroke-linecap="round" stroke-linejoin="round""#
            } else {
                ""
            };
            let paint = if shape.fill {
                String::from(r#"fill="black""#)
            } else {
                format!(
                    r#"fill="none" stroke="black" stroke-width="{}"{ends}"#,
                    shape.width
                )
            };
            let _ = write!(svg, r#"<path d="{data}" {paint}/>"#);
        }
        svg.push_str("</svg>");
        svg
    }

    /// The icon as an icon of the component kit, such as a menu item's, which the kit draws in
    /// the color of its text.
    pub fn kit_icon(self) -> gpui_component::Icon {
        gpui_component::Icon::default().data(self.svg().as_bytes())
    }

    /// The icon as an element of the given side and color.
    pub fn element(self, side: f32, color: Hsla) -> impl IntoElement {
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _: &mut App| paint(self, bounds, color, window),
        )
        .size(px(side))
        .flex_none()
    }
}

/// The icon files that the component library's parts ask for, and the chrome's icon that answers
/// each.
pub const ASKED_ICONS: [(&str, Icon); 15] = [
    ("icons/check.svg", Icon::Check),
    ("icons/minus.svg", Icon::Minus),
    ("icons/plus.svg", Icon::Plus),
    ("icons/chevron-right.svg", Icon::ChevronRight),
    ("icons/chevron-left.svg", Icon::ChevronLeft),
    ("icons/chevron-down.svg", Icon::ChevronDown),
    ("icons/chevron-up.svg", Icon::ChevronUp),
    ("icons/close.svg", Icon::Close),
    ("icons/search.svg", Icon::Search),
    ("icons/copy.svg", Icon::Copy),
    ("icons/external-link.svg", Icon::OpenLink),
    ("icons/window-minimize.svg", Icon::Minus),
    ("icons/window-maximize.svg", Icon::WindowMaximize),
    ("icons/window-restore.svg", Icon::WindowRestore),
    ("icons/window-close.svg", Icon::Close),
];

/// The asset source of an app that shows the chrome: it answers the icon files of
/// [`ASKED_ICONS`] from the chrome's own icons, and no other file.
#[derive(Clone, Copy, Debug, Default)]
pub struct IconAssets;

impl AssetSource for IconAssets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(ASKED_ICONS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, icon)| Cow::Owned(icon.svg().into_bytes())))
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(ASKED_ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::new_static(name))
            .collect())
    }
}

/// Paints an icon into a square at the top left of `bounds`.
fn paint(icon: Icon, bounds: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let side = bounds.size.width.min(bounds.size.height);
    let unit = side / px(24.0);
    let at = |x: f32, y: f32| -> Point<Pixels> {
        point(
            bounds.origin.x + px(x * unit),
            bounds.origin.y + px(y * unit),
        )
    };
    for shape in icon.shapes() {
        let mut builder = if shape.fill {
            PathBuilder::fill()
        } else if shape.round {
            PathBuilder::fill().with_style(PathStyle::Stroke(StrokeOptions {
                line_width: shape.width * unit,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..StrokeOptions::default()
            }))
        } else {
            PathBuilder::stroke(px(shape.width * unit))
        };
        for seg in shape.segs {
            match *seg {
                M(x, y) => builder.move_to(at(x, y)),
                L(x, y) => builder.line_to(at(x, y)),
                C(ax, ay, bx, by, x, y) => {
                    builder.cubic_bezier_to(at(x, y), at(ax, ay), at(bx, by))
                }
                A(radius, large, sweep, x, y) => {
                    let r = px(radius * unit);
                    builder.arc_to(point(r, r), px(0.0), large, sweep, at(x, y));
                }
                Z => builder.close(),
            }
        }
        if let Ok(path) = builder.build() {
            window.paint_path(path, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::AssetSource as _;

    use super::{ASKED_ICONS, Icon, IconAssets, Seg};

    #[test]
    fn the_asked_icon_files_are_the_chrome_icons_as_svg() {
        let check = IconAssets
            .load("icons/check.svg")
            .expect("the source answers")
            .expect("it has the check mark");
        let text = String::from_utf8(check.into_owned()).expect("an SVG is text");
        assert_eq!(
            text,
            concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">"#,
                r#"<path d="M5 12.5L9.5 17L19 7.5" fill="none" stroke="black" stroke-width="2"/>"#,
                "</svg>"
            )
        );
        assert_eq!(IconAssets.load("icons/eye.svg").expect("it answers"), None);
        let listed = IconAssets.list("icons/").expect("it lists");
        assert_eq!(listed.len(), ASKED_ICONS.len());
        for window_icon in [
            "icons/window-minimize.svg",
            "icons/window-maximize.svg",
            "icons/window-restore.svg",
            "icons/window-close.svg",
        ] {
            let svg = IconAssets
                .load(window_icon)
                .expect("asset source answers")
                .expect("window control icon present");
            let text = String::from_utf8(svg.into_owned()).expect("utf8 svg");
            assert!(text.starts_with("<svg "), "{window_icon}: {text}");
        }
        assert!(Icon::Save.svg().starts_with("<svg "));
        assert!(Icon::FolderOpen.svg().starts_with("<svg "));
        assert_ne!(
            Icon::FolderOpen.svg(),
            Icon::Folder.svg(),
            "titlebar Open icon must stay visually distinct from header Documents Folder icon"
        );
    }

    #[test]
    fn an_arc_and_a_fill_keep_their_flags_in_the_svg() {
        let unlink = Icon::Unlink.svg();
        assert!(unlink.contains("A4 4 0 0 0 7 16"), "{unlink}");
        let more = Icon::MoreVertical.svg();
        assert!(more.contains(r#"fill="black""#), "{more}");
    }

    #[test]
    fn every_icon_stays_inside_its_grid_and_starts_each_figure() {
        for icon in Icon::ALL {
            for shape in icon.shapes() {
                assert!(matches!(shape.segs.first(), Some(Seg::M(..))), "{icon:?}");
                for seg in shape.segs {
                    let points: Vec<(f32, f32)> = match *seg {
                        Seg::M(x, y) | Seg::L(x, y) | Seg::A(_, _, _, x, y) => vec![(x, y)],
                        Seg::C(ax, ay, bx, by, x, y) => vec![(ax, ay), (bx, by), (x, y)],
                        Seg::Z => Vec::new(),
                    };
                    for (x, y) in points {
                        assert!(
                            (0.0..=24.0).contains(&x) && (0.0..=24.0).contains(&y),
                            "{icon:?}"
                        );
                    }
                }
            }
        }
    }
}
