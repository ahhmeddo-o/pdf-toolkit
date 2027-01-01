//! Syntax tree shared by the parser and the layout engine.

/// Page and body-text settings extracted from the document preamble.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DocumentConfig {
    pub body_size: f32,
    pub margin_left: f32,
    pub margin_right: f32,
    pub margin_top: f32,
    pub margin_bottom: f32,
    /// `report`-style documents start every chapter on a fresh page.
    pub chaptered: bool,
}

impl Default for DocumentConfig {
    fn default() -> Self {
        Self {
            body_size: 11.0,
            margin_left: 72.0,
            margin_right: 72.0,
            margin_top: 72.0,
            margin_bottom: 72.0,
            chaptered: false,
        }
    }
}

/// A parsed LaTeX-subset document: preamble settings plus a flat list of blocks.
#[derive(Debug, Clone, Default)]
pub(crate) struct Document {
    pub config: DocumentConfig,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct TextStyle {
    pub bold: bool,
    pub italic: bool,
}

#[derive(Debug, Clone)]
pub(crate) enum Inline {
    Text { text: String, style: TextStyle },
    Math(Vec<MathNode>),
    LineBreak,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListKind {
    Itemize,
    Enumerate,
    Description,
}

#[derive(Debug, Clone)]
pub(crate) struct ListItem {
    /// Explicit `\item[label]` override; `None` uses the list's own marker.
    pub label: Option<Vec<Inline>>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone)]
pub(crate) enum Block {
    Paragraph {
        content: Vec<Inline>,
        /// Set by `\noindent` before the paragraph.
        no_indent: bool,
    },
    Heading {
        level: u8,
        numbered: bool,
        content: Vec<Inline>,
    },
    DisplayMath(MathBlock),
    List {
        kind: ListKind,
        items: Vec<ListItem>,
    },
    Quote(Vec<Block>),
    Center(Vec<Block>),
    FlushLeft(Vec<Block>),
    Title {
        title: Vec<Inline>,
        author: Option<Vec<Inline>>,
        date: Option<Vec<Inline>>,
    },
    TitlePage(Vec<TitlePageItem>),
    Abstract(Vec<Block>),
    Bibliography(Vec<Vec<Inline>>),
    PageBreak,
    VerticalSpace(f32),
    Appendix,
    TableOfContents,
    ListOfTables,
    Table(TableBlock),
}

#[derive(Debug, Clone)]
pub(crate) enum TitlePageItem {
    Paragraph {
        content: Vec<Inline>,
        /// Font size multiplier relative to the body size.
        size_factor: f32,
        center: bool,
    },
    Space(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ColumnAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TableRule {
    Top,
    Mid,
    Bottom,
}

#[derive(Debug, Clone)]
pub(crate) enum TableRow {
    Rule(TableRule),
    Cells(Vec<Vec<Inline>>),
}

#[derive(Debug, Clone)]
pub(crate) struct TableBlock {
    pub caption: Option<Vec<Inline>>,
    pub columns: Vec<ColumnAlign>,
    pub rows: Vec<TableRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DisplayLayout {
    Single,
    Align,
    Gather,
}

#[derive(Debug, Clone)]
pub(crate) struct MathBlock {
    pub layout: DisplayLayout,
    pub numbered: bool,
    /// Rows of cells; single/gather rows always have one cell.
    pub rows: Vec<Vec<Vec<MathNode>>>,
}

impl MathBlock {
    pub(crate) fn is_empty(&self) -> bool {
        self.rows
            .iter()
            .all(|row| row.iter().all(|cell| cell.is_empty()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StyleLevel {
    Display,
    Text,
    Script,
    ScriptScript,
}

/// Math style level, current font size in PDF points, and active alphabet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MathStyle {
    pub level: StyleLevel,
    pub size: f32,
    pub alphabet: MathAlphabet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AtomClass {
    Ord,
    Op,
    Bin,
    Rel,
    Open,
    Close,
    Punct,
    Inner,
    /// Not an atom; used for style switches that produce no box.
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MathAlphabet {
    Italic,
    Upright,
    Bold,
    DoubleStruck,
    Script,
    Sans,
    Mono,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FracMode {
    Auto,
    Display,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MatrixKind {
    Matrix,
    Pmatrix,
    Bmatrix,
    BraceMatrix,
    Vmatrix,
    DoubleVmatrix,
    Cases,
    Aligned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AccentKind {
    Hat,
    WideHat,
    Tilde,
    WideTilde,
    Bar,
    Overline,
    Underline,
    Vec,
    Dot,
    Ddot,
    Check,
    Breve,
    Acute,
    Grave,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StackKind {
    Over,
    Under,
}

#[derive(Debug, Clone)]
pub(crate) enum MathNode {
    /// ASCII letter; rendered with the current math alphabet.
    Ident(char),
    /// ASCII digit; rendered upright unless the alphabet changes it.
    Digit(char),
    /// A concrete Unicode symbol with a spacing class.
    Symbol {
        ch: char,
        class: AtomClass,
    },
    /// Upright text inside math (Cairo text font).
    Text {
        text: String,
        class: AtomClass,
    },
    /// Applies a math alphabet to letters and digits in `body`.
    Alphabet {
        alphabet: MathAlphabet,
        body: Vec<MathNode>,
    },
    Group(Vec<MathNode>),
    Frac {
        mode: FracMode,
        num: Vec<MathNode>,
        den: Vec<MathNode>,
        bar: bool,
    },
    Sqrt {
        index: Option<Vec<MathNode>>,
        body: Vec<MathNode>,
    },
    Script {
        base: Box<MathNode>,
        sub: Option<Vec<MathNode>>,
        sup: Option<Vec<MathNode>>,
        limits: Option<bool>,
    },
    BigOp {
        ch: char,
        integral: bool,
        limits: bool,
    },
    OpName {
        text: String,
        limits: bool,
    },
    Delim {
        left: Option<char>,
        body: Vec<MathNode>,
        right: Option<char>,
    },
    SizedDelim {
        delim: Option<char>,
        height_factor: f32,
        class: AtomClass,
    },
    Matrix {
        kind: MatrixKind,
        rows: Vec<Vec<Vec<MathNode>>>,
    },
    Accent {
        kind: AccentKind,
        body: Vec<MathNode>,
    },
    Stack {
        kind: StackKind,
        annotation: Vec<MathNode>,
        base: Vec<MathNode>,
    },
    Boxed(Vec<MathNode>),
    /// Horizontal space in ems; negative values are kerns.
    Space(f32),
    /// Switches the style level for the rest of the current list.
    StyleMark(StyleLevel),
}
